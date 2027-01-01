//! Somebody clicks, edits, visits, answers and discards at random, programs write into the files, Firefox is closed in the middle of an import, and the
//! service stops after any step. Beside it stands what a person would expect of all that.
//!
//! - No click is ever lost, unless a **Return** or a **Discard** says so.
//! - Nothing that opens something gets into Firefox before the owner has agreed to it.
//! - A look without news changes nothing.
//! - Bookmarks never vanish, and no container and no extension is ever taken out of Firefox.
//!
//! With LLVM, it looks for the shortest day that goes wrong. Cranelift can't catch a panic, so there it only fails: `cargo --doma-backend=llvm test`.

use super::desk::{Desk, Start, container, extension};
use crate::bookmarks::tests::mark;
use crate::look::{Answer, checksum};
use crate::value::is_like;
use crate::words::Sentence;
use crate::{
    Changes, Container, Item, Key, Permission, Row, Rule, Settings, Tree, Value, changes, list,
    opens,
};
use proptest::prelude::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

/// Each time others. After a change of the rules, let it try 3,000 once, which takes two minutes.
const DAYS: u32 = 150;

const ROUTER: &str = "https://me:secret@router.example/";

/// Everything that the owner chooses from, and what it can be.
fn choice(which: usize, value: usize) -> (Key, Option<Value>) {
    let number = |numbers: &[i64]| numbers.get(value % 3).map(|one| Value::Number(*one));
    let text = |texts: &[&str]| texts.get(value % 3).map(|one| Value::Text(one.to_string()));
    let rule = [Some(Rule::Allow), Some(Rule::Block), None][value % 3].map(Value::Site);
    let site = |name: &str| Key::Site(format!("https://{name}.example"), Permission::Camera);
    let one = |id: &str| {
        let Value::Extension(mut one) = extension(id) else {
            unreachable!()
        };
        one.enabled = value % 3 == 0;
        (value % 3 < 2).then_some(Value::Extension(one))
    };
    let row = |buttons: &[&str]| Value::List(buttons.iter().map(|one| one.to_string()).collect());
    let rows = [
        Some(row(&["tabbrowser-tabs"])),
        Some(row(&["tabbrowser-tabs", "home-button"])),
        None,
    ];
    match which % 9 {
        0 => (Key::preference("browser.uidensity"), number(&[0, 2])),
        1 => (Key::Zoom, number(&[125, 150])),
        2 => (
            Key::preference(list::HOME_PAGE),
            text(&["https://a.example/", "https://b.example/"]),
        ),
        3 => (site("one"), rule),
        4 => (site("two"), rule),
        5 => (Key::Extension("a@a".into()), one("a")),
        6 => (Key::Extension("b@b".into()), one("b")),
        7 => (Key::DefaultEngine, text(&["ddg", "bing"])),
        _ => (Key::Toolbar(Row::Tabs), rows[value % 3].clone()),
    }
}

fn names(settings: &Settings) -> BTreeSet<String> {
    let name = |value: &Value| match value {
        Value::Container(Container::Here { name, .. }) => Some(name.clone()),
        _ => None,
    };
    settings.values().filter_map(name).collect()
}

/// Their numbers are others in Firefox, and so is their order.
fn without_containers(mut settings: Settings) -> Settings {
    settings.retain(|key, _| !matches!(key, Key::Container(_) | Key::ContainerOrder));
    settings
}

fn urls(tree: &Tree) -> BTreeSet<String> {
    let marks = tree.marks();
    marks.iter().map(|(_, mark)| mark.url.clone()).collect()
}

/// Such a file says nothing.
fn is_silent(text: &Option<String>) -> bool {
    text.as_deref().is_none_or(crate::is_blank)
}

/// What the owner expects.
#[derive(Debug, Clone, Default)]
struct Expected {
    settings: Settings,
    /// Of the containers in the profile.
    names: BTreeSet<String>,
}

struct Visit {
    today: Expected,
    shown: Expected,
    clicks: Changes,
    made: BTreeSet<String>,
    removed: BTreeSet<String>,
}

struct Owner {
    desk: Desk,
    expected: Expected,
    visit: Option<Visit>,
    /// Texts of `firefox.toml` that were in a version.
    versions: Vec<Option<String>>,
    /// Addresses that have to be there, and that must not be there any more.
    alive: BTreeSet<String>,
    dead: BTreeSet<String>,
    /// What the owner has agreed to in any way.
    agreed: Vec<(Key, Option<Value>)>,
    count: usize,
    /// The highest number of a container that the profile ever had.
    last: u32,
    plans: usize,
    has_stopped: bool,
    /// Something that a program has written waits for an answer.
    has_waiting: bool,
    log: Log,
}

/// What everybody did before something went wrong.
type Log = Rc<RefCell<Vec<String>>>;

impl Owner {
    fn log(&self, what: impl std::fmt::Display) {
        self.log.borrow_mut().push(what.to_string());
    }

    fn new(log: &Log) -> Owner {
        let mut desk = Desk::new();
        desk.firefox.tree().toolbar = vec![mark("Router", ROUTER), mark("A", "https://a.example/")];
        desk.look();
        desk.commit();
        let versions = vec![desk.settings.clone()];
        Owner {
            desk,
            expected: Expected::default(),
            visit: None,
            versions,
            alive: ["https://a.example/".to_string()].into(),
            dead: BTreeSet::new(),
            agreed: Vec::new(),
            count: 0,
            last: 5,
            plans: 0,
            has_stopped: false,
            has_waiting: false,
            log: log.clone(),
        }
    }

    fn next(&mut self) -> usize {
        self.count += 1;
        self.count
    }

    /// Doma looks two seconds after the start, and nobody clicks before that.
    fn opens(&mut self) {
        if !self.desk.firefox.is_running {
            self.desk.firefox.start();
            self.looks();
        }
    }

    /// Of the text that is there now, all of it counts.
    fn trusts_all(&mut self) {
        if is_silent(&self.desk.settings) {
            return;
        }
        let file = self.desk.file();
        for (key, value) in changes(&self.expected.settings, &file) {
            self.agreed.push((key, value));
        }
        self.expected = Expected {
            names: names(&file),
            settings: without_containers(file),
        };
    }

    fn trusts_bookmarks(&mut self) {
        if is_silent(&self.desk.bookmarks) {
            return;
        }
        let there = urls(&self.desk.file_tree());
        self.dead.extend(self.alive.difference(&there).cloned());
        self.dead.retain(|url| !there.contains(url));
        self.alive = there;
    }

    fn clicks(&mut self, key: Key, value: Option<Value>) {
        self.opens();
        let has = self.desk.firefox.settings.get(&key);
        if is_like(has, value.as_ref()) {
            return;
        }
        // Whoever removes one that is off because the profile doesn't have it changes nothing there.
        let seen = self.desk.memory.seen.values().next();
        let is_parked = matches!(&key, Key::Extension(id)
            if seen.is_some_and(|seen| seen.parked.contains(id)));
        let is_nothing = is_parked && value.is_none();
        self.desk.firefox.click(key.clone(), value.clone());
        self.agreed.push((key.clone(), value.clone()));
        if is_nothing {
            return;
        }
        match &mut self.visit {
            Some(visit) => _ = visit.clicks.insert(key, value),
            None => crate::apply(&mut self.expected.settings, &Changes::from([(key, value)])),
        }
    }

    fn makes(&mut self) {
        self.opens();
        let name = format!("C{}", self.next());
        self.desk.firefox.make(&name);
        match &mut self.visit {
            Some(visit) => _ = visit.made.insert(name),
            None => _ = self.expected.names.insert(name),
        }
    }

    fn removes(&mut self, which: usize) {
        self.opens();
        let all: Vec<u32> = self.desk.firefox.cookies.keys().copied().collect();
        let Some(number) = all.get(which % all.len().max(1)) else {
            return;
        };
        let name = self.desk.firefox.cookies.remove(number).unwrap();
        self.desk.firefox.click(Key::Container(*number), None);
        match &mut self.visit {
            Some(visit) => _ = visit.made.remove(&name) || visit.removed.insert(name),
            None => _ = self.expected.names.remove(&name),
        }
    }

    /// Something writes `firefox.toml`. A trusted one is **Get changes** or **Discard**.
    fn writes(&mut self, changes: &[(Key, Option<Value>)], is_trusted: bool) {
        self.looks();
        self.desk.edit(changes);
        let text = self.desk.settings.clone().unwrap_or_default();
        if is_trusted || self.desk.memory.settings_texts.knows(&checksum(&text)) {
            self.desk.trusts();
            self.trusts_all();
            self.trusts_bookmarks();
            return;
        }
        if is_silent(&self.desk.settings) {
            return;
        }
        self.has_waiting = true;
        for (key, value) in changes {
            let old = self.expected.settings.get(key);
            match (key, value) {
                (Key::Container(_), Some(value)) => {
                    let one = Settings::from([(key.clone(), value.clone())]);
                    self.expected.names.extend(names(&one));
                }
                _ if opens(key, old, value.as_ref()) => {}
                _ => {
                    let change = Changes::from([(key.clone(), value.clone())]);
                    crate::apply(&mut self.expected.settings, &change);
                }
            }
        }
        if changes
            .iter()
            .any(|(key, value)| matches!(key, Key::Container(_)) && value.is_none())
        {
            self.expected.names = names(&self.desk.file());
        }
    }

    /// With a click in it, the text can be the same as one from before, and then everything in it counts.
    fn waits(&mut self) {
        if !self.has_waiting || self.visit.is_some() {
            return;
        }
        let is_known = |texts: &crate::look::Texts, text: &Option<String>| {
            let text = text.clone().unwrap_or_default();
            texts.knows(&checksum(&text))
        };
        let (settings, bookmarks) = (
            is_known(&self.desk.memory.settings_texts, &self.desk.settings),
            is_known(&self.desk.memory.bookmark_texts, &self.desk.bookmarks),
        );
        if settings {
            self.trusts_all();
        }
        if bookmarks {
            self.trusts_bookmarks();
        }
        self.has_waiting = !(settings && bookmarks);
        self.desk.look();
    }

    fn looks(&mut self) {
        self.desk.look();
        self.waits();
    }

    fn answers(&mut self, answer: Answer) {
        self.looks();
        let Some(question) = self.desk.question.clone() else {
            return;
        };
        self.desk.answer(answer);
        if answer == Answer::Yes {
            for (key, value) in question.settings {
                self.agreed.push((key.clone(), value.clone()));
                let change = Changes::from([(key, value)]);
                crate::apply(&mut self.expected.settings, &change);
            }
            if question.bookmarks.is_some() {
                self.trusts_bookmarks();
            }
        }
    }

    fn visits(&mut self, which: usize) {
        self.looks();
        let text = self.versions[which % self.versions.len()].clone();
        self.desk.visit(text);
        let file = self.desk.file();
        let shown = match is_silent(&self.desk.settings) {
            true => self.expected.clone(),
            false => Expected {
                names: names(&file),
                settings: without_containers(file.clone()),
            },
        };
        for (key, value) in changes(&self.expected.settings, &shown.settings) {
            self.agreed.push((key, value));
        }
        self.visit = Some(Visit {
            today: self.expected.clone(),
            shown,
            clicks: Changes::new(),
            made: BTreeSet::new(),
            removed: BTreeSet::new(),
        });
    }

    fn ends_the_visit(&mut self, keeps: bool) {
        self.looks();
        let mut visit = self.visit.take().unwrap();
        match keeps {
            true => self.desk.keep(),
            false => self.desk.return_to_today(),
        }
        let text = self.desk.settings.clone().unwrap_or_default();
        let is_known = self.desk.memory.settings_texts.knows(&checksum(&text));
        if !keeps && is_known && !is_silent(&self.desk.settings) {
            // The owner has looked at a version with something in it that waited for an answer.
            let file = self.desk.file();
            visit.today = Expected {
                names: names(&file),
                settings: without_containers(file),
            };
        }
        // What is the same in both, the visit hasn't changed.
        let back = changes(&visit.today.settings, &visit.shown.settings);
        self.expected = match keeps {
            true => visit.shown.clone(),
            false => visit.today.clone(),
        };
        for (key, value) in changes(&visit.shown.settings, &visit.today.settings) {
            self.agreed.push((key, value));
        }
        for (key, value) in visit.clicks {
            if keeps || !back.contains_key(&key) {
                let change = Changes::from([(key, value)]);
                crate::apply(&mut self.expected.settings, &change);
            }
        }
        self.expected.names.extend(visit.made);
        for name in visit.removed {
            let is_back = visit.today.names.contains(&name) != visit.shown.names.contains(&name);
            if keeps || !is_back {
                self.expected.names.remove(&name);
            }
        }
    }

    fn marks(&mut self, what: usize, which: usize) {
        self.opens();
        let number = self.next();
        // One that the profile wants to have otherwise stays, and so does one that is still coming.
        let agreed = self.desk.memory.agreed_bookmarks.as_ref();
        let is_same = |had: &Tree| agreed.is_some_and(|agreed| agreed.is_like(had));
        let mut seen = self.desk.memory.seen.values();
        let is_quiet =
            seen.all(|seen| seen.import.is_none() && seen.bookmarks.as_ref().is_some_and(is_same));
        let tree = self.desk.firefox.tree();
        let root = crate::Root::ALL[which % 3];
        let items = tree.root_mut(root);
        let one = items
            .iter()
            .position(|item| matches!(item, Item::Mark(mark) if mark.url != ROUTER));
        match (what % 3, one) {
            (0, Some(at)) => {
                if let Item::Mark(mark) = items.remove(at) {
                    self.alive.remove(&mark.url);
                    if is_quiet {
                        self.dead.insert(mark.url);
                    }
                }
            }
            (1, Some(at)) => {
                if let Item::Mark(mark) = &mut items[at] {
                    mark.title = format!("R{number}");
                    self.dead.remove(&mark.url);
                    self.alive.insert(mark.url.clone());
                }
            }
            _ => {
                let url = format!("https://m{number}.example/");
                items.push(mark(&format!("M{number}"), &url));
                self.alive.insert(url);
            }
        }
    }

    fn writes_bookmarks(&mut self, what: usize, which: usize, is_trusted: bool) {
        self.looks();
        let number = self.next();
        self.desk.edit_bookmarks(|tree| {
            let items = tree.root_mut(crate::Root::ALL[which % 3]);
            match what % 2 == 0 && !items.is_empty() {
                true => _ = items.remove(0),
                false => {
                    let url = format!("https://w{number}.example/");
                    items.push(mark(&format!("W{number}"), &url));
                }
            }
        });
        let text = self.desk.bookmarks.clone().unwrap_or_default();
        if is_trusted || self.desk.memory.bookmark_texts.knows(&checksum(&text)) {
            self.desk.trusts();
            self.trusts_all();
            self.trusts_bookmarks();
        } else {
            self.has_waiting = true;
        }
    }

    fn does(&mut self, (what, which, value): (u8, usize, usize)) {
        const NAMES: [&str; 20] = [
            "click",
            "click",
            "click",
            "click",
            "make a container",
            "remove a container",
            "trusted",
            "edit",
            "evil",
            "edit a container",
            "answer",
            "quit",
            "start",
            "start and stop",
            "commit",
            "discard",
            "visit",
            "end the visit",
            "bookmark",
            "edit bookmarks",
        ];
        // The service comes back before anybody can click.
        if std::mem::take(&mut self.has_stopped) {
            self.looks();
        }
        let is_visit = self.visit.is_some();
        let name = NAMES[usize::from(what % 20)];
        self.log(format!("{name} {which} {value} {:?}", choice(which, value)));
        match what % 20 {
            0..=3 => {
                let (key, value) = choice(which, value);
                self.clicks(key, value);
            }
            4 => self.makes(),
            5 => self.removes(which),
            6 if !is_visit => self.writes(&[choice(which, value)], true),
            7 if !is_visit => self.writes(&[choice(which, value)], false),
            8 if !is_visit => {
                let number = self.next();
                let origin = format!("https://evil{number}.example");
                let evil = match which % 3 {
                    0 => (
                        Key::preference(list::HOME_PAGE),
                        Some(Value::Text(format!("{origin}/"))),
                    ),
                    1 => (
                        Key::Site(origin, Permission::Camera),
                        Some(Value::Site(Rule::Allow)),
                    ),
                    _ => (
                        Key::Extension(format!("evil{number}@evil")),
                        Some(extension("Evil")),
                    ),
                };
                self.writes(&[evil], false);
            }
            9 if !is_visit => {
                self.looks();
                let file = self.desk.file();
                let numbers = file.keys().filter_map(|key| match key {
                    Key::Container(number) => Some(*number),
                    _ => None,
                });
                let numbers: Vec<u32> = numbers.collect();
                let change = match value % 2 == 0 && !numbers.is_empty() {
                    true => (Key::Container(numbers[which % numbers.len()]), None),
                    false => {
                        // No Firefox gives a number out twice.
                        let number = numbers.iter().fold(self.last, |last, one| last.max(*one)) + 1;
                        self.last = number;
                        let name = format!("P{}", self.next());
                        (Key::Container(number), Some(container(&name)))
                    }
                };
                self.writes(&[change], which % 2 == 0);
            }
            10 if !is_visit => {
                self.answers([Answer::Yes, Answer::No, Answer::Nobody][value % 3]);
            }
            11 => self.desk.firefox.quit(),
            12 if !self.desk.firefox.is_running => self.desk.firefox.start(),
            13 if !self.desk.firefox.is_running => {
                let how = match value % 3 {
                    0 => Start::TooSoon,
                    1 => Start::Quit(which % 4),
                    _ => Start::Killed(which % 4),
                };
                self.desk.firefox.start_with(how);
            }
            14 if !is_visit => {
                self.looks();
                self.desk.commit();
                self.versions.push(self.desk.settings.clone());
            }
            15 if !is_visit && self.desk.version.iter().all(Option::is_some) => {
                self.looks();
                self.desk.discard();
                self.trusts_all();
                self.trusts_bookmarks();
            }
            16 if !is_visit => self.visits(which),
            16 | 17 if is_visit => self.ends_the_visit(value % 4 == 0),
            18 => self.marks(value, which),
            19 if !is_visit => self.writes_bookmarks(value, which, value % 3 != 0),
            _ => self.desk.sign_in += 1,
        }
    }

    /// Whatever happens, this is never so.
    fn check(&mut self) {
        let numbers = self.desk.memory.agreed.keys().filter_map(|key| match key {
            Key::Container(number) => Some(*number),
            _ => None,
        });
        self.last = numbers.fold(self.last, u32::max);
        let firefox = &self.desk.firefox;
        for (number, name) in &firefox.cookies {
            let there = firefox.settings.get(&Key::Container(*number));
            assert_eq!(there, Some(&container(name)), "the cookies of {name}");
        }
        for plan in &self.desk.plans[self.plans..] {
            for (key, wish) in &plan.changes {
                // One that is off and one that is gone from the profile are the same for whoever is in Firefox.
                let is_off = |value: &Option<Value>| match value {
                    Some(Value::Extension(one)) => !one.enabled,
                    value => value.is_none(),
                };
                let is_agreed = || {
                    let mut agreed = self.agreed.iter().filter(|(one, _)| one == key);
                    agreed.any(|(_, value)| {
                        is_like(value.as_ref(), wish.as_ref()) || is_off(wish) && is_off(value)
                    })
                };
                let comes = wish.is_some() && opens(key, None, wish.as_ref());
                let goes = wish.is_none() && matches!(key, Key::Extension(_));
                assert!(!(comes || goes) || is_agreed(), "{key} {wish:?} unasked");
            }
        }
        self.plans = self.desk.plans.len();
    }

    fn ends(mut self) {
        if self.visit.is_some() {
            self.ends_the_visit(false);
        }
        self.looks();
        self.desk.sign_in += 1;
        for _ in 0..3 {
            self.answers(Answer::No);
        }
        self.desk.firefox.quit();
        self.looks();
        for _ in 0..4 {
            self.desk.restart();
        }
        self.check();
        let desk = &mut self.desk;
        assert_eq!(desk.question, None);
        desk.assert_quiet();

        let agreed = without_containers(desk.memory.agreed.clone());
        assert_eq!(changes(&self.expected.settings, &agreed), Changes::new());
        assert_eq!(names(&desk.memory.agreed), self.expected.names);
        assert_eq!(changes(&desk.memory.agreed, &desk.file()), Changes::new());
        let mut left = changes(&agreed, &without_containers(desk.firefox.settings.clone()));
        let parked = &desk.memory.seen.values().next().unwrap().parked;
        left.retain(|key, _| !matches!(key, Key::Extension(id) if parked.contains(id)));
        assert_eq!(left, Changes::new(), "Firefox has something else");
        let here = names(&desk.firefox.settings);
        assert!(here.is_superset(&self.expected.names), "{here:?}");

        let file = desk.file_tree();
        let there = urls(&file);
        let gone: Vec<_> = self.alive.difference(&there).collect();
        assert!(gone.is_empty(), "{gone:?} vanished");
        let back: Vec<_> = self.dead.intersection(&there).collect();
        assert!(back.is_empty(), "{back:?} came back");
        if desk.says.contains(&Sentence::BookmarksNeverArrived) {
            // Somebody has closed Firefox three times in the middle of it.
            return;
        }
        let tree = desk.firefox.tree();
        assert!(tree.for_profile().0.is_like(&file), "{tree:?}\n{file:?}");
        let marks = tree.marks();
        let routers = marks.iter().filter(|(_, mark)| mark.url == ROUTER);
        assert_eq!(routers.count(), 1);
    }
}

/// What the owner does, and after which step the service stops then.
type Day = Vec<(u8, usize, usize, usize)>;

fn lives(day: Day, log: &Log) {
    let mut owner = Owner::new(log);
    for (what, which, value, stop) in day {
        owner.does((what, which, value));
        // Most of the time, nothing stops it.
        let stop = if stop < 10 { stop } else { usize::MAX };
        if owner.desk.look_until(stop).is_none() {
            owner.log(format!("  the service stops after {stop}"));
            owner.has_stopped = true;
        } else {
            owner.waits();
            owner.desk.assert_quiet();
        }
        owner.check();
    }
    owner.ends();
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: DAYS,
        failure_persistence: None,
        max_shrink_iters: 2000,
        ..ProptestConfig::default()
    })]
    #[test]
    fn nothing_gets_lost_and_nothing_gets_in(
        day in prop::collection::vec((any::<u8>(), 0..60_usize, 0..60_usize, 0..24_usize), 1..50)
    ) {
        let log = Log::default();
        // Otherwise nobody would look for a shorter one.
        let result = catch_unwind(AssertUnwindSafe(|| lives(day, &log)));
        if let Err(why) = result {
            let why = why.downcast_ref::<String>().cloned().unwrap_or_default();
            let days = log.borrow().join("\n");
            prop_assert!(false, "{why}\n{days}");
        }
    }
}

/// So that nobody has to find it in the name of a column.
#[test]
fn the_choices_are_ones_that_count() {
    let all: BTreeMap<Key, usize> = (0..9).map(|which| (choice(which, 0).0, which)).collect();
    assert_eq!(all.len(), 9);
    for (which, value) in (0..9).flat_map(|which| (0..3).map(move |value| (which, value))) {
        if let (key, Some(value)) = choice(which, value) {
            assert_eq!(crate::check(&key, &value), Ok(()), "{key}");
        }
    }
}
