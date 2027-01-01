//! A made-up computer: both files as real texts, a Firefox that does what the real one was seen to do, and a service that can stop after each step.

use crate::look::*;
use crate::value::is_like;
use crate::{
    Container, Extension, Key, Part, Root, Settings, Tree, Unknown, Value, is_blank, read,
    read_bookmarks, tidy, write, write_bookmarks,
};
use std::collections::{BTreeMap, BTreeSet};

/// How an import goes on after Firefox has started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Whole,
    /// Closed before it has erased anything.
    TooSoon,
    /// So many of its four pieces came, and then somebody closed Firefox. It says that all is done.
    Quit(usize),
    /// The same, and nobody could say anything.
    Killed(usize),
}

pub struct Firefox {
    pub folder: String,
    pub settings: Settings,
    pub unknown: Unknown,
    pub facts: Facts,
    pub arriving: BTreeMap<String, Extension>,
    theme: Option<String>,
    /// Files that Firefox throws away when it looks at them.
    pub damaged: BTreeSet<String>,
    /// What it doesn't take, whoever writes it.
    pub refuses: BTreeSet<Key>,
    pub bookmarks: Option<BookmarksNow>,
    pub import: Option<Tree>,
    pub is_running: bool,
    pub start: Option<u64>,
    pub files: BTreeMap<String, Stamp>,
    /// Who has the cookies of each container: the first name of it.
    pub cookies: BTreeMap<u32, String>,
}

impl Firefox {
    /// Used for years, and closed.
    pub fn new() -> Firefox {
        let facts = Facts {
            migration: Some(185),
            last_container: Some(5),
            engines: ["google", "ddg", "bing"].map(String::from).into(),
            ..Facts::default()
        };
        Firefox {
            folder: "x.default".into(),
            settings: Settings::new(),
            unknown: Unknown::default(),
            facts,
            arriving: BTreeMap::new(),
            theme: None,
            damaged: BTreeSet::new(),
            refuses: BTreeSet::new(),
            bookmarks: Some(BookmarksNow {
                made: 1000,
                mobile_changed: 1000,
                ..BookmarksNow::default()
            }),
            import: None,
            is_running: false,
            start: Some(1),
            files: BTreeMap::new(),
            cookies: BTreeMap::new(),
        }
    }

    fn save(&mut self, file: &str) {
        self.files.entry(file.into()).or_default().changed += 1;
    }

    pub fn now(&self) -> FirefoxNow {
        let mut settings = self.settings.clone();
        settings.retain(|key, _| !self.unknown.has(key));
        let mut facts = self.facts.clone();
        facts.arriving = self.arriving.keys().cloned().collect();
        FirefoxNow {
            folder: self.folder.clone(),
            is_running: self.is_running,
            start: self.start,
            known: Known {
                settings,
                unknown: self.unknown.clone(),
            },
            bookmarks: self.bookmarks.clone(),
            facts,
            files: self.files.clone(),
        }
    }

    pub fn start(&mut self) {
        self.start_with(Start::Whole);
    }

    pub fn start_with(&mut self, how: Start) {
        self.is_running = true;
        self.start = Some(self.start.unwrap_or_default() + 1);
        for (id, one) in std::mem::take(&mut self.arriving) {
            if !self.damaged.contains(&id) {
                let key = Key::Extension(id);
                self.settings.insert(key, Value::Extension(one));
            }
        }
        if let Some(theme) = self.theme.take() {
            let key = Key::Extension(theme.clone());
            if self.settings.contains_key(&key) {
                self.settings.insert(Key::Theme, Value::Text(theme));
            }
        }
        let refuses = &self.refuses;
        self.settings.retain(|key, _| !refuses.contains(key));
        self.save("prefs.js");
        self.save("search.json.mozlz4");
        self.imports(how);
        if how != Start::Whole {
            self.is_running = false;
        }
    }

    fn imports(&mut self, how: Start) {
        let now = 10_000 + self.start.unwrap_or_default() as i64;
        let made = self.bookmarks.get_or_insert_default();
        if made.made == 0 {
            made.made = now;
            made.mobile_changed = now;
        }
        if !made.import_waits || how == Start::TooSoon {
            return;
        }
        let whole = self.import.clone().unwrap_or_default();
        let last = last_piece(&whole);
        let pieces = match how {
            Start::Quit(pieces) | Start::Killed(pieces) => pieces.min(3),
            _ => 4,
        };
        let mut tree = Tree::default();
        for (at, root) in Root::ALL.into_iter().enumerate() {
            let items = whole.root(root);
            let end = match last {
                Some((own, from)) if own == root => from,
                _ => items.len(),
            };
            if at < pieces {
                tree.root_mut(root).extend(items[..end].iter().cloned());
            }
        }
        if let Some((root, from)) = last.filter(|_| pieces == 4) {
            let items = whole.root(root)[from..].iter().cloned();
            tree.root_mut(root).extend(items);
        }
        made.tree = tree;
        made.mobile_changed = now;
        made.import_waits = matches!(how, Start::Killed(_));
    }

    pub fn quit(&mut self) {
        self.is_running = false;
    }

    /// Somebody clicks.
    pub fn click(&mut self, key: Key, value: impl Into<Option<Value>>) {
        match value.into() {
            Some(value) => _ = self.settings.insert(key, value),
            None => _ = self.settings.remove(&key),
        }
        tidy(&mut self.settings);
        self.save("prefs.js");
    }

    /// Somebody makes a container.
    pub fn make(&mut self, name: &str) -> u32 {
        let last = self.facts.last_container.get_or_insert(5);
        *last += 1;
        let number = *last;
        self.cookies.insert(number, name.into());
        self.click(Key::Container(number), container(name));
        number
    }

    pub fn tree(&mut self) -> &mut Tree {
        &mut self.bookmarks.get_or_insert_default().tree
    }

    /// What `crates/firefox-files` does with a plan, for these keys of it.
    fn write(&mut self, plan: &Plan, is_now: &dyn Fn(&Key) -> bool) {
        let now = plan.changes.iter().filter(|(key, _)| is_now(key));
        // A theme comes on together with its extension, so that one goes first.
        let (themes, others): (Vec<_>, Vec<_>) = now.partition(|(key, _)| **key == Key::Theme);
        for (key, wish) in others.into_iter().chain(themes) {
            match (key, wish) {
                (Key::Extension(id), Some(Value::Extension(one))) => {
                    match self.settings.contains_key(key) {
                        true => {
                            let value = Value::Extension(one.clone());
                            self.settings.insert(key.clone(), value);
                        }
                        false => _ = self.arriving.insert(id.clone(), one.clone()),
                    }
                }
                (Key::Extension(id), None) if plan.park.contains(id) => {
                    if let Some(Value::Extension(one)) = self.settings.get_mut(key) {
                        one.enabled = false;
                    }
                }
                (Key::Extension(id), None) => {
                    assert!(!self.settings.contains_key(key), "{id} is taken out");
                    self.arriving.remove(id);
                }
                (Key::Theme, Some(Value::Text(id))) if self.arriving.contains_key(id) => {
                    self.theme = Some(id.clone());
                }
                (Key::Container(number), Some(Value::Container(Container::Here { name, .. }))) => {
                    let last = self.facts.last_container.get_or_insert(5);
                    *last = (*last).max(*number);
                    self.cookies.entry(*number).or_insert_with(|| name.clone());
                    self.settings.extend([(key.clone(), wish.clone().unwrap())]);
                }
                (Key::Container(number), None) => {
                    assert!(*number < 6, "container {number} is taken out");
                    self.settings.remove(key);
                }
                (_, Some(value)) => _ = self.settings.insert(key.clone(), value.clone()),
                (_, None) => _ = self.settings.remove(key),
            }
        }
        tidy(&mut self.settings);
        // Two lines in `prefs.js`.
        if is_now(&Key::Zoom) {
            let made = self.bookmarks.get_or_insert_default();
            if let Some(tree) = &plan.bookmarks {
                self.import = Some(tree.clone());
                made.import_waits = true;
            } else if plan.ends_import {
                made.import_waits = false;
            }
        }
        self.save("prefs.js");
        self.save("search.json.mozlz4");
    }
}

pub fn container(name: &str) -> Value {
    Value::Container(Container::Here {
        name: name.into(),
        color: "blue".into(),
        icon: "circle".into(),
    })
}

pub fn extension(name: &str) -> Value {
    Value::Extension(Extension {
        name: name.into(),
        ..Extension::default()
    })
}

pub struct Desk {
    /// As it is on the disk.
    pub memory: Memory,
    pub settings: Option<String>,
    pub bookmarks: Option<String>,
    /// The last version.
    pub version: [Option<String>; 2],
    pub firefox: Firefox,
    pub switches: Switches,
    pub sign_in: u32,
    /// Today's `firefox.toml`, while an earlier one is there.
    today: Option<Option<String>>,
    /// What addons.mozilla.org doesn't have.
    pub nowhere: BTreeSet<String>,
    /// Files of a step that are in their place.
    in_place: BTreeMap<String, String>,
    pub question: Option<Question>,
    pub says: Vec<Sentence>,
    /// Everything that a step has put into Firefox.
    pub plans: Vec<Plan>,
    /// How often a file was written.
    pub writes: usize,
}

/// The two halves of a step. The first one is renamed first.
const FILES: [&str; 2] = ["prefs.js", "others"];

fn half(key: &Key) -> usize {
    usize::from(matches!(
        key.part(),
        Part::Extensions | Part::Theme | Part::Containers | Part::Sites
    ))
}

impl Desk {
    pub fn new() -> Desk {
        Desk {
            memory: Memory::default(),
            settings: None,
            bookmarks: None,
            version: [None, None],
            firefox: Firefox::new(),
            switches: Switches::default(),
            sign_in: 1,
            today: None,
            nowhere: BTreeSet::new(),
            in_place: BTreeMap::new(),
            question: None,
            says: Vec::new(),
            plans: Vec::new(),
            writes: 0,
        }
    }

    /// One that has looked at Firefox once, with everything in a version.
    pub fn settled() -> Desk {
        let mut desk = Desk::new();
        desk.look();
        desk.commit();
        desk
    }

    pub fn is_visit(&self) -> bool {
        self.today.is_some()
    }

    pub fn sight(&self) -> Sight {
        let settings = match self.settings.as_deref().filter(|text| !is_blank(text)) {
            None => FileNow::Silent,
            Some(text) => match read(text) {
                Err(_) => FileNow::Broken,
                Ok(read) => FileNow::Says {
                    checksum: checksum(text),
                    is_in_a_version: self.version[0].is_some(),
                    is_whole: read.is_whole,
                    what: read.known,
                },
            },
        };
        let bookmarks = match self.bookmarks.as_deref().filter(|text| !is_blank(text)) {
            None => FileNow::Silent,
            Some(text) => match read_bookmarks(text) {
                Err(_) => FileNow::Broken,
                Ok(read) => FileNow::Says {
                    checksum: checksum(text),
                    is_in_a_version: self.version[1].is_some(),
                    is_whole: read.is_whole,
                    what: read.tree,
                },
            },
        };
        Sight {
            switches: self.switches,
            settings,
            bookmarks,
            firefox: Some(self.firefox.now()),
            sign_in: self.sign_in.to_string(),
            is_visit: self.is_visit(),
        }
    }

    pub fn look(&mut self) -> Decision {
        self.look_until(usize::MAX).expect("nothing stops it")
    }

    /// The service stops after so many steps. `None`: it did.
    pub fn look_until(&mut self, stop: usize) -> Option<Decision> {
        let mut steps = Steps(stop);
        self.recover(&mut steps)?;
        let decision = look(&self.memory, &self.sight());
        self.does(decision, &mut steps)
    }

    pub fn answer(&mut self, answer: Answer) -> Decision {
        let question = self.question.take().expect("somebody asks");
        let decision = answered(&self.memory, &self.sight(), &question, answer);
        self.does(decision, &mut Steps(usize::MAX))
            .expect("nothing stops it")
    }

    /// What the service does with a decision.
    fn does(&mut self, mut decision: Decision, steps: &mut Steps) -> Option<Decision> {
        // It is only in the memory of the service.
        self.question = None;
        let settings = (!decision.settings.is_empty()).then(|| {
            let old = self.settings.clone().unwrap_or_default();
            write(&old, &decision.settings).expect("it can be written")
        });
        let bookmarks = decision.bookmarks.as_ref().map(|tree| {
            let old = self.bookmarks.clone().unwrap_or_default();
            write_bookmarks(&old, tree).expect("it can be written")
        });
        if let Some(text) = &settings {
            decision.wrote_settings(&checksum(text));
        }
        if let Some(text) = &bookmarks {
            decision.wrote_bookmarks(&checksum(text));
        }
        steps.next()?;
        self.memory = decision.first.clone();
        if let Some(text) = settings {
            steps.next()?;
            assert!(!self.is_visit(), "a visit has changed a file");
            self.settings = Some(text).filter(|text| !text.is_empty());
            self.writes += 1;
        }
        if let Some(text) = bookmarks {
            steps.next()?;
            assert!(!self.is_visit(), "a visit has changed a file");
            self.bookmarks = Some(text).filter(|text| !text.is_empty());
            self.writes += 1;
        }
        steps.next()?;
        self.memory = decision.then.clone();
        if decision.commits_itself.settings {
            self.version[0] = self.settings.clone();
        }
        if decision.commits_itself.bookmarks {
            self.version[1] = self.bookmarks.clone();
        }
        self.question = decision.question.clone();
        if let Some(question) = &self.question {
            let lines = question.lines(&self.memory, &|_| None);
            assert!(!lines.is_empty(), "a question without a line: {question:?}");
        }
        self.says = decision.says.clone();
        if let Some(plan) = &decision.plan
            && !self.firefox.is_running
        {
            self.step(plan, steps)?;
        }
        Some(decision)
    }

    fn step(&mut self, plan: &Plan, steps: &mut Steps) -> Option<()> {
        let missing = plan.get.intersection(&self.nowhere).cloned().collect();
        let number = self.firefox.files.get("prefs.js").copied();
        let number = number.unwrap_or_default().changed;
        let ready = FILES.map(|file| (file.to_string(), format!("{file} {number}")));
        steps.next()?;
        self.memory = begin(
            &self.memory,
            &self.firefox.now(),
            plan,
            ready.clone().into(),
        );
        self.plans.push(plan.clone());
        let plan = plan.without(&missing);
        for (at, (name, checksum)) in ready.into_iter().enumerate() {
            steps.next()?;
            self.firefox.write(&plan, &|key| half(key) == at);
            self.in_place.insert(name, checksum);
        }
        steps.next()?;
        self.memory = written(&self.memory, &self.firefox.now());
        Some(())
    }

    /// A step that somebody has interrupted.
    fn recover(&mut self, steps: &mut Steps) -> Option<()> {
        let seen = self.memory.seen.get(&self.firefox.folder);
        let Some(step) = seen.and_then(|seen| seen.step.clone()) else {
            return Some(());
        };
        let missing = step.plan.get.intersection(&self.nowhere).cloned().collect();
        let plan = step.plan.without(&missing);
        match resume(&step, self.firefox.start, &self.in_place) {
            Resume::Finish(files) => {
                for file in files {
                    steps.next()?;
                    let at = FILES.iter().position(|one| *one == file).unwrap();
                    self.firefox.write(&plan, &|key| half(key) == at);
                    self.in_place
                        .insert(file.clone(), step.ready[&file].clone());
                }
                steps.next()?;
                self.memory = written(&self.memory, &self.firefox.now());
            }
            Resume::TakeBack => {
                steps.next()?;
                self.memory = taken_back(&self.memory, &self.firefox.now());
            }
        }
        Some(())
    }

    /// Somebody writes into `firefox.toml`: a program, an editor, or Git.
    pub fn edit(&mut self, changes: &[(Key, Option<Value>)]) {
        let old = self.settings.clone().unwrap_or_default();
        let changes = changes.iter().cloned().collect();
        self.settings = Some(write(&old, &changes).unwrap());
    }

    pub fn edit_bookmarks(&mut self, change: impl FnOnce(&mut Tree)) {
        let old = self.bookmarks.clone().unwrap_or_default();
        let mut tree = read_bookmarks(&old).unwrap().tree;
        change(&mut tree);
        tree.tidy();
        self.bookmarks = Some(write_bookmarks(&old, &tree).unwrap());
    }

    pub fn commit(&mut self) {
        assert!(!self.is_visit());
        self.version = [self.settings.clone(), self.bookmarks.clone()];
    }

    /// Somebody whom Doma trusts has put this text there.
    pub fn trusts(&mut self) {
        if let Some(text) = &self.settings {
            self.memory.settings_texts.learn(checksum(text));
        }
        if let Some(text) = &self.bookmarks {
            self.memory.bookmark_texts.learn(checksum(text));
        }
    }

    /// The owner clicks **Discard** for everything. A file that no version has turns that part off.
    pub fn discard(&mut self) {
        let [settings, bookmarks] = self.version.clone();
        self.switches.settings &= settings.is_some() || self.settings.is_none();
        self.switches.bookmarks &= bookmarks.is_some() || self.bookmarks.is_none();
        (self.settings, self.bookmarks) = (settings, bookmarks);
        self.trusts();
    }

    /// The owner looks at a version with this `firefox.toml`.
    pub fn visit(&mut self, text: Option<String>) {
        let today = std::mem::replace(&mut self.settings, text);
        self.today.get_or_insert(today);
        if let Some(text) = &self.settings {
            self.memory.settings_texts.learn(checksum(text));
        }
    }

    /// Nobody learns this text: if something in it waits for an answer, it still does.
    pub fn return_to_today(&mut self) {
        self.settings = self.today.take().expect("a visit");
    }

    /// **Keep this version**
    pub fn keep(&mut self) {
        self.today = None;
    }

    /// Firefox is opened and closed once, with a look after each.
    pub fn restart(&mut self) {
        self.firefox.start();
        self.look();
        self.firefox.quit();
        self.look();
    }

    pub fn agreed(&self, key: &Key) -> Option<&Value> {
        self.memory.agreed.get(key)
    }

    /// What the file says.
    pub fn file(&self) -> Settings {
        let text = self.settings.as_deref().unwrap_or_default();
        read(text).unwrap().known.settings
    }

    pub fn file_tree(&self) -> Tree {
        let text = self.bookmarks.as_deref().unwrap_or_default();
        read_bookmarks(text).unwrap().tree
    }

    pub fn has_the_same_bookmarks(&self) -> bool {
        let now = self.firefox.bookmarks.as_ref();
        now.is_some_and(|now| now.tree.is_like(&self.file_tree()))
    }

    pub fn seen(&self) -> &Seen {
        &self.memory.seen[&self.firefox.folder]
    }

    /// All of it says the same about this one.
    pub fn assert_everywhere(&self, key: &Key, value: Option<&Value>) {
        let all = [
            ("what counts", self.agreed(key).cloned()),
            ("the file", self.file().get(key).cloned()),
            ("Firefox", self.firefox.settings.get(key).cloned()),
        ];
        for (who, has) in all {
            assert!(is_like(has.as_ref(), value), "{who} has {has:?} for {key}");
        }
    }

    /// Without news, nothing happens.
    pub fn assert_quiet(&mut self) {
        // The rules have to come to an end by themselves, and not because of this.
        for seen in self.memory.seen.values_mut() {
            seen.done = None;
        }
        let (memory, writes, plans) = (self.memory.clone(), self.writes, self.plans.len());
        self.look();
        let [before, after] =
            [&memory, &self.memory].map(|memory| serde_json::to_value(memory).unwrap());
        let mut others = Vec::new();
        compare("", &before, &after, &mut others);
        assert!(
            others.is_empty(),
            "it remembers something else: {others:#?}"
        );
        assert_eq!(self.writes, writes, "it writes the files again");
        let again = &self.plans[plans..];
        assert!(again.is_empty(), "it writes into Firefox again: {again:?}");
    }
}

/// Only what is different, because a whole memory is long.
fn compare(
    path: &str,
    one: &serde_json::Value,
    other: &serde_json::Value,
    found: &mut Vec<String>,
) {
    if let (Some(one), Some(other)) = (one.as_object(), other.as_object()) {
        let keys: BTreeSet<&String> = one.keys().chain(other.keys()).collect();
        for key in keys {
            let of = |map: &serde_json::Map<String, serde_json::Value>| {
                map.get(key).cloned().unwrap_or_default()
            };
            compare(&format!("{path}/{key}"), &of(one), &of(other), found);
        }
    } else if one != other {
        found.push(format!("{path}: {one} is {other}"));
    }
}

/// How far the service gets.
struct Steps(usize);

impl Steps {
    fn next(&mut self) -> Option<()> {
        self.0 = self.0.checked_sub(1)?;
        Some(())
    }
}

pub fn titles(tree: &Tree) -> Vec<String> {
    let marks = tree.marks();
    marks.iter().map(|(_, mark)| mark.title.clone()).collect()
}
