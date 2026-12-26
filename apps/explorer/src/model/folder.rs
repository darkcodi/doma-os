//! One folder's window: what is in it, in which order, and what each row says.

use crate::disk::read::Entry;
use crate::home::{Home, shown};
use crate::kinds::Kind;
use crate::rules::{InFolder, Lasting, Repo, Rules, what_goes};
use crate::words::{self, Now};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

/// How a folder is shown. Every folder remembers its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Look {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub icons: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    pub sort: Sort,
    /// From Z to A, from new to old.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub backwards: bool,
    /// Where icons were put by hand, by name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub places: BTreeMap<String, (i32, i32)>,
    /// In logical pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<(f32, f32)>,
}

/// What a list is ordered by. Folders come first in any case.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sort {
    AfterRestart,
    Repository,
    Size,
    Changed,
    /// Also what a newer version may have written that this one doesn't know.
    #[default]
    #[serde(other)]
    Name,
}

/// Whether the contents are there yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    /// Too early to say anything. Most folders are read before anybody notices.
    Early,
    /// It takes a while, and the window says so.
    Slow,
    Ready,
    /// It can't be read, for this reason.
    Failed(String),
}

/// The part of a window that a group of files is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ground {
    /// Solid: it stays.
    Kept,
    /// Hatched: it goes.
    Temporary,
    /// Neither, because nobody knows or the profile has no say here.
    Plain,
}

/// A group of files on one ground.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    pub ground: Ground,
    /// The line above it: a word, and what it means.
    pub ledge: Option<(&'static str, String)>,
    /// Places in [`Folder::entries`], in the order they are shown.
    pub items: Vec<usize>,
}

/// One file or folder as it is shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub folder: bool,
    /// Drawn like something that won't last.
    pub temporary: bool,
    /// `Kept`, `Temporary`, `Kept with Projects`, `Until restart`.
    pub lasting: String,
    /// `persistent`, `temporary`, `inherited`.
    pub value: &'static str,
    /// Kept only because of a folder above it. Said more quietly.
    pub inherited: bool,
    /// How far it is on its way into persistent storage.
    pub percent: Option<u8>,
    pub repo: &'static str,
    /// Has an entry of its own, and not only its folder's.
    pub repo_own: bool,
    pub size: String,
    pub changed: String,
    pub selected: bool,
    /// Waits to be moved to another folder.
    pub cut: bool,
    pub link: bool,
    pub broken: bool,
}

/// What a folder's window is about.
#[derive(Debug, Clone)]
pub struct Folder {
    pub path: PathBuf,
    pub entries: Vec<Entry>,
    pub reading: Reading,
    pub selected: BTreeSet<OsString>,
    pub look: Look,
    pub zones: Vec<Zone>,
    pub(super) rules: InFolder,
    /// What is kept inside of it, although it isn't kept itself.
    pub(super) kept_inside: BTreeMap<OsString, Vec<String>>,
    /// The turn of the last question about its contents.
    pub(super) turn: u64,
    /// Something changed while it was being read, so it has to be read once more.
    pub(super) again: bool,
    /// These get selected as soon as they are there.
    pub(super) select_next: BTreeSet<OsString>,
}

/// What a row depends on besides its folder.
pub struct Around<'a> {
    pub now: &'a Now,
    pub home: &'a Home,
    pub rules: Option<&'a Rules>,
    pub keeping: &'a dyn Fn(&str) -> Option<u8>,
    pub lapsing: &'a BTreeSet<String>,
    pub cut: &'a dyn Fn(&std::path::Path) -> bool,
}

impl Folder {
    pub(super) fn new(
        path: PathBuf,
        look: Look,
        turn: u64,
        rules: Option<&Rules>,
        home: &Home,
    ) -> Self {
        let mut folder = Folder {
            rules: InFolder::new(rules, home, &path),
            path,
            entries: Vec::new(),
            reading: Reading::Early,
            selected: BTreeSet::new(),
            look,
            zones: Vec::new(),
            kept_inside: BTreeMap::new(),
            turn,
            again: false,
            select_next: BTreeSet::new(),
        };
        folder.arrange(rules, home);
        folder
    }

    /// The state of something in here.
    pub fn state_of(&self, name: &OsStr) -> (Lasting, Repo) {
        self.rules.of(name.to_str())
    }

    pub fn entry(&self, name: &OsStr) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.name == name)
    }

    /// Everything that is shown, in order.
    pub fn shown(&self) -> impl Iterator<Item = &Entry> {
        let places = self.zones.iter().flat_map(|zone| &zone.items);
        places.filter_map(|place| self.entries.get(*place))
    }

    pub fn count(&self) -> usize {
        self.zones.iter().map(|zone| zone.items.len()).sum()
    }

    /// Whether what is in here survives a restart, where nothing says otherwise.
    pub fn most(&self) -> &Lasting {
        self.rules.most()
    }

    /// The selected entries that are shown, in order.
    pub fn chosen(&self) -> Vec<&Entry> {
        self.shown()
            .filter(|entry| self.selected.contains(&entry.name))
            .collect()
    }

    /// Sorts everything into zones. Called whenever the files, the rules or the order change.
    pub(super) fn arrange(&mut self, rules: Option<&Rules>, home: &Home) {
        self.rules = InFolder::new(rules, home, &self.path);
        self.kept_inside.clear();
        if let (Some(rules), Some(short)) = (rules, home.short(&self.path)) {
            let short = short.trim_end_matches('/').to_owned();
            for entry in self.entries.iter().filter(|entry| entry.folder) {
                let Some(name) = entry.text() else { continue };
                let inside = rules.kept_inside(&format!("{short}/{name}"));
                if !inside.is_empty() {
                    self.kept_inside.insert(entry.name.clone(), inside);
                }
            }
        }
        let mut order: Vec<usize> = (0..self.entries.len())
            .filter(|at| self.look.hidden || !self.entries[*at].is_hidden())
            .collect();
        let states: Vec<(Lasting, Repo)> = self
            .entries
            .iter()
            .map(|e| self.state_of(&e.name))
            .collect();
        order.sort_by(|a, b| {
            let (x, y) = (&self.entries[*a], &self.entries[*b]);
            let by = match self.look.sort {
                Sort::Name => Ordering::Equal,
                Sort::AfterRestart => lasting_rank(&states[*a].0).cmp(&lasting_rank(&states[*b].0)),
                Sort::Repository => repo_rank(states[*a].1).cmp(&repo_rank(states[*b].1)),
                Sort::Size if x.folder && y.folder => x.items.cmp(&y.items),
                Sort::Size => x.size.cmp(&y.size),
                Sort::Changed => x.changed.cmp(&y.changed),
            };
            let by = by.then_with(|| natural(&x.name.to_string_lossy(), &y.name.to_string_lossy()));
            let by = if self.look.backwards {
                by.reverse()
            } else {
                by
            };
            y.folder.cmp(&x.folder).then(by)
        });
        self.zones = self.zones_of(order, &states, home);
    }

    fn zones_of(&self, order: Vec<usize>, states: &[(Lasting, Repo)], home: &Home) -> Vec<Zone> {
        let whole = |ground, ledge, items| {
            vec![Zone {
                ground,
                ledge,
                items,
            }]
        };
        match self.rules.most() {
            Lasting::Unknown | Lasting::Elsewhere => return whole(Ground::Plain, None, order),
            Lasting::Kept | Lasting::With(_) | Lasting::InRepo => {
                // A file that only the repository kept, and that was left out of it, is temporary in here.
                return whole(Ground::Kept, None, order);
            }
            Lasting::Temporary => {}
        }
        let (temporary, kept): (Vec<usize>, Vec<usize>) = order
            .into_iter()
            .partition(|at| states[*at].0.is_temporary());
        if kept.is_empty() && !home.is_home(&self.path) {
            let words = "Everything in here is gone after the next restart".to_string();
            return whole(Ground::Temporary, Some(("Temporary", words)), temporary);
        }
        vec![
            Zone {
                ground: Ground::Kept,
                ledge: None,
                items: kept,
            },
            Zone {
                ground: Ground::Temporary,
                ledge: Some(("Temporary", "Gone after the next restart".into())),
                items: temporary,
            },
        ]
    }

    /// What one row says.
    pub fn row(&self, entry: &Entry, around: &Around) -> Row {
        let (lasting, repo) = self.state_of(&entry.name);
        let path = self.path.join(&entry.name);
        let short = around.home.short(&path);
        let lapsing = short
            .as_ref()
            .is_some_and(|short| around.lapsing.contains(short));
        let name = shown(&entry.name);
        Row {
            id: format!("explorer.item.{name}"),
            kind: match entry.kind {
                // Encrypted text is something to keep to oneself.
                Kind::Text if repo == Repo::Encrypted => Kind::Key,
                kind => kind,
            },
            folder: entry.folder,
            temporary: lasting.is_temporary(),
            lasting: if lapsing && lasting.is_temporary() {
                "Until restart".into()
            } else {
                lasting.words()
            },
            value: lasting.value(),
            inherited: matches!(lasting, Lasting::With(_)),
            percent: short.as_deref().and_then(around.keeping),
            repo: repo.words(),
            repo_own: short
                .as_ref()
                .is_some_and(|short| around.rules.is_some_and(|rules| rules.has_entry(short))),
            size: match (entry.folder, entry.items) {
                (true, Some(items)) => words::items(items),
                (true, None) => String::new(),
                (false, _) if entry.broken => String::new(),
                (false, _) => words::size(entry.size),
            },
            changed: around.now.day(entry.changed),
            selected: self.selected.contains(&entry.name),
            cut: (around.cut)(&path),
            link: entry.link.is_some(),
            broken: entry.broken,
            name,
        }
    }

    /// What the status line says about what is kept, and the value that tests wait for.
    pub(super) fn status(
        &self,
        home: &Home,
        rules: Option<&Rules>,
        lapsing: &BTreeSet<String>,
    ) -> (String, &'static str) {
        let chosen = self.chosen();
        let about = |name: String, lasting: &Lasting, lapsing: bool, inside: &[String]| {
            let words = match lasting {
                Lasting::Temporary if lapsing => {
                    "stays until the next restart, and is temporary from then on".to_string()
                }
                Lasting::Temporary => format!("Temporary, {}", what_goes(inside)),
                Lasting::Unknown | Lasting::Elsewhere => return String::new(),
                lasting => lasting.words(),
            };
            format!("{name}: {words}")
        };
        match chosen.as_slice() {
            [] if home.is_home(&self.path) || self.zones.len() > 1 => {
                let count = |ground| {
                    let zone = self.zones.iter().find(|zone| zone.ground == ground);
                    words::number(zone.map_or(0, |zone| zone.items.len()) as u64)
                };
                match self.rules.most() {
                    Lasting::Unknown => (String::new(), ""),
                    Lasting::Temporary => (
                        format!(
                            "{} kept, {} temporary",
                            count(Ground::Kept),
                            count(Ground::Temporary)
                        ),
                        "",
                    ),
                    lasting => (about("Home".into(), lasting, false, &[]), lasting.value()),
                }
            }
            [] => {
                let (Some(rules), Some(short)) = (rules, home.short(&self.path)) else {
                    return (String::new(), "");
                };
                let lasting = rules.lasting(&short);
                let lapsing = lapsing.contains(&short);
                (
                    about(home.title(&self.path), &lasting, lapsing, &[]),
                    lasting.value(),
                )
            }
            [one] => {
                let (lasting, _) = self.state_of(&one.name);
                let short = home.short(&self.path.join(&one.name));
                let lapsing = short.is_some_and(|short| lapsing.contains(&short));
                let inside = self
                    .kept_inside
                    .get(&one.name)
                    .map_or(&[][..], Vec::as_slice);
                (
                    about(shown(&one.name), &lasting, lapsing, inside),
                    lasting.value(),
                )
            }
            several => {
                let states: Vec<Lasting> =
                    several.iter().map(|e| self.state_of(&e.name).0).collect();
                let temporary = states.iter().filter(|s| s.is_temporary()).count();
                let same = states
                    .iter()
                    .all(|state| state.value() == states[0].value());
                let value = if same { states[0].value() } else { "" };
                let words = match temporary {
                    _ if states[0].value().is_empty() => "selected".to_string(),
                    0 => "selected, all kept".into(),
                    all if all == states.len() => "selected, all temporary".into(),
                    some => format!(
                        "selected, {} kept and {} temporary",
                        states.len() - some,
                        some
                    ),
                };
                (
                    format!("{} {words}", words::items(several.len() as u64)),
                    value,
                )
            }
        }
    }

    /// Selects the entries with these names, and nothing else.
    pub(super) fn select(&mut self, names: impl IntoIterator<Item = OsString>) {
        self.selected = names.into_iter().collect();
    }

    /// Whether another file here has this name.
    pub fn is_taken(&self, name: &str, except: &OsStr) -> bool {
        let others = self.entries.iter().filter(|entry| entry.name != except);
        others
            .into_iter()
            .any(|entry| entry.name.as_os_str() == OsStr::new(name))
    }
}

fn lasting_rank(lasting: &Lasting) -> u8 {
    match lasting {
        Lasting::Kept | Lasting::InRepo => 0,
        Lasting::With(_) => 1,
        Lasting::Temporary => 2,
        Lasting::Unknown | Lasting::Elsewhere => 3,
    }
}

fn repo_rank(repo: Repo) -> u8 {
    match repo {
        Repo::Included => 0,
        Repo::Encrypted => 1,
        Repo::LeftOut => 2,
        Repo::No => 3,
    }
}

/// The order people expect: `walk-2` before `walk-10`, and `a` beside `A`.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let (p, q) = match (x.peek().copied(), y.peek().copied()) {
            // Names that only differ in what was skipped still need an order.
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(p), Some(q)) => (p, q),
        };
        if p.is_ascii_digit() && q.is_ascii_digit() {
            let (m, n) = (number(&mut x), number(&mut y));
            // The longer number is the larger one, once zeros in front are gone.
            let by = m.len().cmp(&n.len()).then_with(|| m.cmp(&n));
            if by != Ordering::Equal {
                return by;
            }
            continue;
        }
        let by = p.to_lowercase().cmp(q.to_lowercase());
        if by != Ordering::Equal {
            return by;
        }
        x.next();
        y.next();
    }
}

fn number(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut digits = String::new();
    while let Some(digit) = chars.next_if(char::is_ascii_digit) {
        if digit != '0' || !digits.is_empty() {
            digits.push(digit);
        }
    }
    digits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_names_count() {
        let mut names = [
            "walk-10", "walk-2", "Walk-1", "apple", "walk-02", "Zebra", "über", "walk",
        ];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(
            names,
            [
                "apple", "walk", "Walk-1", "walk-02", "walk-2", "walk-10", "Zebra", "über"
            ]
        );
        assert_eq!(natural("a", "a"), Ordering::Equal);
        assert_eq!(
            natural("99999999999999999999999", "100000000000000000000000"),
            Ordering::Less
        );
    }

    #[test]
    fn a_look_from_another_version_is_read_as_far_as_it_goes() {
        let look: Look =
            serde_json::from_str(r#"{"sort":"by-smell","icons":true,"new":1}"#).unwrap();
        assert_eq!(
            look,
            Look {
                icons: true,
                ..Look::default()
            }
        );
    }
}
